package releasefeed_test

import (
	"testing"

	"github.com/dilla-chat/dilla/internal/releasefeed"
)

// The server's tag follows its version line: v up to 0.1.x (the old tags), server-v from 0.2.0 on.
func TestServerTagFollowsTheVersionLine(t *testing.T) {
	for version, want := range map[string]string{
		"0.1.0-gpui17": "v0.1.0-gpui17",
		"0.1.9":        "v0.1.9",
		"0.0.0-dev":    "v0.0.0-dev",
		"0.2.0":        "server-v0.2.0",
		"0.2.0-rc.1":   "server-v0.2.0-rc.1",
		"0.10.0":       "server-v0.10.0",
		"1.0.0":        "server-v1.0.0",
		"1.1.0":        "server-v1.1.0",
		"":             "server-v",
		"x.y.z":        "server-vx.y.z",
	} {
		if got := releasefeed.ServerTag(version); got != want {
			t.Errorf("ServerTag(%q) = %q, want %q", version, got, want)
		}
	}
}
