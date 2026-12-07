package botstrings

import "testing"

func TestReleaseRunningCopy(t *testing.T) {
	if got := ReleaseRunning("v0.1.0-gpui14"); got != "This server now runs v0.1.0-gpui14" {
		t.Fatalf("ReleaseRunning = %q", got)
	}
	if got := ReleaseCut(); got != "The full notes are on the release page." {
		t.Fatalf("ReleaseCut = %q", got)
	}
}
