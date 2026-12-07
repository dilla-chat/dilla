//go:build !dilla_testhost

package main

import "testing"

// Preflight C11: without -tags dilla_testhost the host has no releases feed key or endpoint of its own (its feed
// client refuses every request instead), and no -version flag.
func TestAnUntaggedHostHasNoReleasesSeam(t *testing.T) {
	if newReleasesSeam != nil {
		t.Fatal("the releases feed seam is built without the dilla_testhost tag")
	}
	if _, err := parseFlags([]string{"-version", "1.2.0"}); err == nil {
		t.Fatal("-version is a flag without the dilla_testhost tag")
	}
}
