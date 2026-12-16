package client_test

import (
	"testing"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/bot/client"
)

// The managed Bot speaks dillad's one wire (protocol/07-versioning.md): its client keeps its own
// constant so the Bot binary need not import dillad's auth package, and this pins the two equal.
func TestBotWireVersionIsDillads(t *testing.T) {
	if client.WireVersion != auth.WireVersion {
		t.Fatalf("bot client.WireVersion = %d, dillad's auth.WireVersion = %d", client.WireVersion, auth.WireVersion)
	}
	if auth.WireVersion != 10 {
		t.Fatalf("auth.WireVersion = %d, want 10 (custom server emoji and token reactions)", auth.WireVersion)
	}
}
