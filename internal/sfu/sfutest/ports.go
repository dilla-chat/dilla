// Package sfutest is test support for packages that boot an in-process LiveKit.
//
// `go test ./...` runs package test binaries in parallel, so two packages that each pick fixed
// LiveKit ports collide, and a port asked of the kernel on :0 and released is free only until some
// other test takes it (ci:local go-2, 2026-11-30). Every package outside internal/sfu takes both
// ports from FreePorts, which leases them (internal/testports): from outside the kernel's ephemeral
// range and outside the fixed ports internal/sfu's own tests use (7880–7999, one test binary, run
// serially), and held for the test until its cleanup.
package sfutest

import (
	"testing"

	"github.com/dilla-chat/dilla/internal/testports"
)

// FreePorts leases a port for LiveKit's signalling listener and one for its media listener; the
// leases end in tb's cleanup, which runs after any cleanup registered later (the SFU's stop).
func FreePorts(tb testing.TB) (tcp, udp int) {
	tb.Helper()
	return Lease(tb), Lease(tb)
}

// Lease leases one port number, free for TCP and UDP, for the rest of tb.
func Lease(tb testing.TB) int {
	tb.Helper()
	l, err := testports.Take(tb.Context())
	if err != nil {
		tb.Fatalf("lease a port: %v", err)
	}
	tb.Cleanup(func() { _ = l.Release() })
	return l.Port
}
