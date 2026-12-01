package testports

import (
	"context"
	"errors"
	"net"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"sync"
	"testing"
	"time"
)

// Leases taken at once, from many goroutines, are all in range and all different.
func TestConcurrentLeasesAreDistinctAndInRange(t *testing.T) {
	const n = 64
	leases := make([]*Lease, n)
	errs := make([]error, n)
	var wg sync.WaitGroup
	for i := range n {
		wg.Go(func() { leases[i], errs[i] = Take(t.Context()) })
	}
	wg.Wait()
	seen := map[int]bool{}
	for i, l := range leases {
		if errs[i] != nil {
			t.Fatalf("Take: %v", errs[i])
		}
		defer func() { _ = l.Release() }()
		if l.Port < First || l.Port >= First+Count {
			t.Errorf("leased %d, outside [%d, %d)", l.Port, First, First+Count)
		}
		if seen[l.Port] {
			t.Errorf("port %d leased twice", l.Port)
		}
		seen[l.Port] = true
	}
}

// The ci:local go-2 flake (2026-11-30): a port probed on :0 and released was taken by another test
// before LiveKit bound it. Here other sockets churn through the kernel's ephemeral ports, as the
// other test binaries on the box do, while each leased number waits as long as an SFU takes to boot
// and is then bound for TCP and for UDP, as LiveKit binds it. None may be taken in between. (The
// :0-and-release pattern under the same churn loses ports within seconds.)
func TestALeasedPortIsStillFreeWhenItsHolderBindsIt(t *testing.T) {
	ctx, stop := context.WithCancel(t.Context())
	var churn sync.WaitGroup
	for range 4 {
		churn.Go(func() { churnEphemeral(ctx) })
	}
	defer func() { stop(); churn.Wait() }()

	var wg sync.WaitGroup
	for range 16 {
		wg.Go(func() {
			for range 10 {
				l, err := Take(t.Context())
				if err != nil {
					t.Errorf("Take: %v", err)
					return
				}
				time.Sleep(20 * time.Millisecond)
				addr := net.JoinHostPort("127.0.0.1", strconv.Itoa(l.Port))
				var lc net.ListenConfig
				ln, err := lc.Listen(t.Context(), "tcp", addr)
				if err != nil {
					t.Errorf("tcp bind of leased %d: %v", l.Port, err)
				} else {
					_ = ln.Close()
				}
				pc, err := lc.ListenPacket(t.Context(), "udp", addr)
				if err != nil {
					t.Errorf("udp bind of leased %d: %v", l.Port, err)
				} else {
					_ = pc.Close()
				}
				_ = l.Release()
			}
		})
	}
	wg.Wait()
}

// churnEphemeral holds a rolling window of kernel-chosen loopback ports until ctx ends.
func churnEphemeral(ctx context.Context) {
	const window = 500
	var lc net.ListenConfig
	tcp := make([]net.Listener, window)
	udp := make([]net.PacketConn, window)
	defer func() {
		for i := range window {
			if tcp[i] != nil {
				_ = tcp[i].Close()
			}
			if udp[i] != nil {
				_ = udp[i].Close()
			}
		}
	}()
	for i := 0; ctx.Err() == nil; i = (i + 1) % window {
		if tcp[i] != nil {
			_ = tcp[i].Close()
		}
		if udp[i] != nil {
			_ = udp[i].Close()
		}
		tcp[i], _ = lc.Listen(ctx, "tcp", "127.0.0.1:0")
		udp[i], _ = lc.ListenPacket(ctx, "udp", "127.0.0.1:0")
	}
}

// A number another program holds, on either protocol, is not free to lease.
func TestANumberInUseIsNotFree(t *testing.T) {
	for _, proto := range []string{"tcp", "udp"} {
		t.Run(proto, func(t *testing.T) {
			l, err := Take(t.Context())
			if err != nil {
				t.Fatalf("Take: %v", err)
			}
			defer func() { _ = l.Release() }()
			addr := net.JoinHostPort("127.0.0.1", strconv.Itoa(l.Port))
			var lc net.ListenConfig
			if proto == "tcp" {
				ln, err := lc.Listen(t.Context(), "tcp", addr)
				if err != nil {
					t.Fatal(err)
				}
				defer func() { _ = ln.Close() }()
			} else {
				pc, err := lc.ListenPacket(t.Context(), "udp", addr)
				if err != nil {
					t.Fatal(err)
				}
				defer func() { _ = pc.Close() }()
			}
			if free(t.Context(), l.Port) {
				t.Errorf("port %d is reported free while a %s socket holds it", l.Port, proto)
			}
		})
	}
}

// A released number can be leased again; a held one cannot (its sentinel is taken).
func TestReleaseGivesTheNumberBack(t *testing.T) {
	l, err := Take(t.Context())
	if err != nil {
		t.Fatalf("Take: %v", err)
	}
	sentinel := net.JoinHostPort("127.0.0.1", strconv.Itoa(l.Port+Count))
	var lc net.ListenConfig
	if ln, err := lc.Listen(t.Context(), "tcp", sentinel); err == nil {
		_ = ln.Close()
		t.Fatalf("the sentinel of held %d could be bound", l.Port)
	}
	if err := l.Release(); err != nil {
		t.Fatalf("Release: %v", err)
	}
	if err := l.Release(); err != nil {
		t.Fatalf("a second Release: %v", err)
	}
	ln, err := lc.Listen(t.Context(), "tcp", sentinel)
	if err != nil {
		t.Fatalf("the sentinel of released %d: %v", l.Port, err)
	}
	_ = ln.Close()
}

// On Linux, an ephemeral range reaching into the leased numbers or their sentinels is refused.
func TestAnOverlappingEphemeralRangeIsRefused(t *testing.T) {
	prev := ephemeralRange
	defer func() { ephemeralRange = prev }()
	for _, tc := range []struct {
		r       string
		refused bool
	}{
		{"32768\t60999\n", false},
		{"49152 65535\n", false},
		{"1024\t65535\n", true},
		{"31000 60999\n", true},
		{"10000 19999\n", false},
	} {
		ephemeralRange = filepath.Join(t.TempDir(), "range")
		if err := os.WriteFile(ephemeralRange, []byte(tc.r), 0o600); err != nil {
			t.Fatal(err)
		}
		err := checkEphemeral()
		if got := errors.Is(err, errEphemeralOverlap); got != (tc.refused && runtime.GOOS == "linux") {
			t.Errorf("range %q: %v, want refused=%v", tc.r, err, tc.refused)
		}
	}
}

// A TCP listener on 127.0.0.1:p alone makes p not free. Linux refuses the wildcard bind beside it,
// macOS (SO_REUSEADDR) does not, which is why free also tries 127.0.0.1 itself.
func TestFreeSeesALoopbackHolder(t *testing.T) {
	ln, err := (&net.ListenConfig{}).Listen(t.Context(), "tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = ln.Close() }()
	port := ln.Addr().(*net.TCPAddr).Port
	if free(t.Context(), port) {
		t.Fatalf("free(%d) is true while 127.0.0.1:%d is held", port, port)
	}
	_ = ln.Close()
	if !free(t.Context(), port) {
		t.Fatalf("free(%d) is false after the holder closed", port)
	}
}
