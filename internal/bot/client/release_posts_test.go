package client

import (
	"context"
	"io"
	"net/http"
	"testing"

	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

func TestConfirmReleasePostUsesTheBotRuntimeRoute(t *testing.T) {
	if got, ok := expectedStatus(http.MethodPost, "bot-runtime/communities/x/release-posts"); !ok || got != 204 {
		t.Fatalf("release-posts route status = %d,%v", got, ok)
	}
	community, channel := testID(21), testID(22)
	c := newTestClient(t, func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/v1/instance" {
			reply(w, http.StatusOK, discovery(testID(99)))
			return
		}
		body, _ := io.ReadAll(r.Body)
		if r.Method != http.MethodPost || r.URL.Path != "/v1/bot-runtime/communities/"+community.String()+"/release-posts" {
			t.Errorf("request = %s %s", r.Method, r.URL.Path)
		}
		var got []any
		if err := cborx.Unmarshal(body, &got); err != nil || len(got) != 3 || got[1] != "v1.2.3" || got[2] != uint64(1) {
			t.Errorf("body = %x (%v)", body, err)
		}
		w.WriteHeader(http.StatusNoContent)
	}, 0)
	s, _ := c.Session("bot-session")
	if err := s.ConfirmReleasePost(context.Background(), community, channel, "v1.2.3", 1); err != nil {
		t.Fatalf("ConfirmReleasePost: %v", err)
	}
	for name, run := range map[string]func() error{
		"empty tag":  func() error { return s.ConfirmReleasePost(context.Background(), community, channel, "", 0) },
		"bad event":  func() error { return s.ConfirmReleasePost(context.Background(), community, channel, "v1", 2) },
		"no channel": func() error { return s.ConfirmReleasePost(context.Background(), community, id.ID{}, "v1", 0) },
	} {
		if err := run(); err == nil {
			t.Errorf("%s: want a refusal", name)
		}
	}
}
