package api_test

import (
	"encoding/json"
	"errors"
	"log/slog"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
)

// Live bugs 2026-12-04: the server logged every call end but no call start. The start that opens a call logs one
// INFO "call started" line with its call id and LiveKit room name (metadata only); a start that joins the live call
// logs nothing more.
func TestACallStartLogsCallStarted(t *testing.T) {
	e, cid, tok := channelEnv(t)
	ch, _, status := newChannel(t, e, cid, tok, 1 /* voice */, 1, 2, "secret-voice-name")
	if status != http.StatusCreated {
		t.Fatalf("voice channel = %d", status)
	}
	var logs lockedBuffer
	calls := api.NewCalls(e.Repo, api.NewResolver(e.Repo), &stubSFU{}, api.CallsConfig{
		LiveKitURL: testLiveKitURL, TURNSecret: testTURNSecret,
		TURNURLs:      []string{"turns:chat.example.test:443?transport=tcp"},
		CredentialTTL: time.Hour,
	}, e.Clk, slog.New(slog.NewJSONHandler(&logs, nil)))
	calls.Register(e.Mux)
	group := seedCallGroup(t, e, ch, cid, callGroupEpoch)
	seedLeaf(t, e, group, deviceOf(t, e, tok), 3, nil)

	if status, body := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/calls", tok, []any{}); status != http.StatusCreated {
		t.Fatalf("first start = %d (%x)", status, body)
	}
	// A second start joins the live call: it opens nothing.
	if status, body := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/calls", tok, []any{}); status != http.StatusOK {
		t.Fatalf("second start = %d (%x)", status, body)
	}
	row, err := e.Repo.GetVoiceSession(t.Context(), ch)
	if err != nil {
		t.Fatal(err)
	}
	var started []map[string]any
	for _, line := range strings.Split(strings.TrimSpace(string(logs.Bytes())), "\n") {
		if line == "" {
			continue
		}
		var entry map[string]any
		if err := json.Unmarshal([]byte(line), &entry); err != nil {
			t.Fatalf("log line %q: %v", line, err)
		}
		if entry["msg"] == "call started" {
			started = append(started, entry)
		}
	}
	if len(started) != 1 {
		t.Fatalf("call started lines = %d, want 1: %s", len(started), string(logs.Bytes()))
	}
	got := started[0]
	if got["level"] != "INFO" || got["call_id"] != ch.String() || got["room"] != row.LivekitRoom {
		t.Fatalf("call started = %v, want INFO with call_id %s and room %s", got, ch, row.LivekitRoom)
	}
	for key := range got {
		switch key {
		case "time", "level", "msg", "call_id", "room":
		default:
			t.Fatalf("call started carries %q: %v", key, got)
		}
	}
	if strings.Contains(string(logs.Bytes()), "secret-voice-name") {
		t.Fatalf("the channel name reached the log: %s", string(logs.Bytes()))
	}
}

// Final fix wave A2: "call started" is the pair of a room that exists. A start whose CreateRoom fails answers an error
// and logs no "call started".
func TestACallWhoseRoomCannotOpenLogsNoStart(t *testing.T) {
	e, cid, tok := channelEnv(t)
	ch, _, status := newChannel(t, e, cid, tok, 1 /* voice */, 1, 2, "voice")
	if status != http.StatusCreated {
		t.Fatalf("voice channel = %d", status)
	}
	var logs lockedBuffer
	calls := api.NewCalls(e.Repo, api.NewResolver(e.Repo), &stubSFU{createFail: errors.New("sfu down")}, api.CallsConfig{
		LiveKitURL: testLiveKitURL, TURNSecret: testTURNSecret,
		TURNURLs:      []string{"turns:chat.example.test:443?transport=tcp"},
		CredentialTTL: time.Hour,
	}, e.Clk, slog.New(slog.NewJSONHandler(&logs, nil)))
	calls.Register(e.Mux)
	group := seedCallGroup(t, e, ch, cid, callGroupEpoch)
	seedLeaf(t, e, group, deviceOf(t, e, tok), 3, nil)

	if status, body := e.Do(http.MethodPost, "/v1/channels/"+ch.String()+"/calls", tok, []any{}); status != http.StatusInternalServerError {
		t.Fatalf("start with the SFU down = %d (%x), want 500", status, body)
	}
	if strings.Contains(string(logs.Bytes()), `"msg":"call started"`) {
		t.Fatalf("a call whose room never opened logged call started: %s", string(logs.Bytes()))
	}
}
