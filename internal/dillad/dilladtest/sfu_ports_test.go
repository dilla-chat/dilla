package dilladtest

import (
	"context"
	"net"
	"net/url"
	"strconv"
	"strings"
	"sync"
	"testing"

	"github.com/dilla-chat/dilla/internal/testports"
)

// CI run 44520186466 and ci:local go-2 (2026-11-30, TestLiveKitURLOverride): a port asked of the
// kernel on :0 and released was taken by another test before LiveKit bound it. With SFUAnyPorts the
// host leases its ports instead (leaseSFUPorts): here hosts start side by side while other sockets
// churn through the kernel's ephemeral ports, as the other test binaries on the box do; every host
// must start, on leased ports no other lease gets until the host closes.
func TestAnyPortSFUsStartBesideEphemeralChurnOnLeasedPorts(t *testing.T) {
	core := corePath(t)
	ctx, stop := context.WithCancel(t.Context())
	var churn sync.WaitGroup
	for range 2 {
		churn.Go(func() { churnEphemeral(ctx) })
	}
	defer func() { stop(); churn.Wait() }()

	const n = 3
	hosts := make([]*Host, n)
	errs := make([]error, n)
	var wg sync.WaitGroup
	for i := range n {
		wg.Go(func() {
			hosts[i], errs[i] = NewHost(context.Background(), HostOptions{
				DataDir: t.TempDir(), CorePath: core, SFU: true, SFUAnyPorts: true,
			})
		})
	}
	wg.Wait()
	closers := make([]func() error, n)
	for i, h := range hosts {
		if h != nil {
			closers[i] = sync.OnceValue(func() error { return h.Close(context.Background()) })
			defer func() { _ = closers[i]() }()
		}
	}
	for i := range hosts {
		if errs[i] != nil {
			t.Fatalf("NewHost %d: %v", i, errs[i])
		}
	}

	for _, h := range hosts {
		u, err := url.Parse(h.SFU().URL())
		if err != nil {
			t.Fatalf("the SFU's URL %q: %v", h.SFU().URL(), err)
		}
		port, _ := strconv.Atoi(u.Port())
		if port < testports.First || port >= testports.First+testports.Count {
			t.Errorf("the SFU is on %d, outside the leased [%d, %d)", port, testports.First, testports.First+testports.Count)
		}
		if len(h.sfuLeases) != 2 || h.sfuLeases[0].Port != port {
			t.Fatalf("the host holds leases %v for an SFU on %d", h.sfuLeases, port)
		}
		if sentinelFree(t, h.sfuLeases[0].Port) || sentinelFree(t, h.sfuLeases[1].Port) {
			t.Errorf("a running SFU's lease is not held")
		}
	}

	h := hosts[0]
	leased := []int{h.sfuLeases[0].Port, h.sfuLeases[1].Port}
	if err := closers[0](); err != nil {
		t.Fatalf("Close: %v", err)
	}
	for _, p := range leased {
		if !sentinelFree(t, p) {
			t.Errorf("port %d is still leased after Close", p)
		}
	}
}

// sentinelFree reports whether port's lease sentinel can be bound, that is, whether nobody holds
// a lease on port.
func sentinelFree(t *testing.T, port int) bool {
	t.Helper()
	ln, err := (&net.ListenConfig{}).Listen(t.Context(), "tcp", net.JoinHostPort("127.0.0.1", strconv.Itoa(port+testports.Count)))
	if err != nil {
		return false
	}
	_ = ln.Close()
	return true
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

// A fixed port is the caller's choice: a taken one fails the start, once, naming the port, rather
// than moving the SFU somewhere the caller does not look.
func TestAFixedPortSFUDoesNotMoveOffATakenPort(t *testing.T) {
	ln, err := (&net.ListenConfig{}).Listen(t.Context(), "tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("hold a tcp port: %v", err)
	}
	defer func() { _ = ln.Close() }()
	held := ln.Addr().(*net.TCPAddr).Port
	udp, err := testports.Take(t.Context())
	if err != nil {
		t.Fatalf("lease a udp port: %v", err)
	}
	defer func() { _ = udp.Release() }()
	_, err = NewHost(context.Background(), HostOptions{
		DataDir: t.TempDir(), CorePath: corePath(t), SFU: true, SFUPort: held, SFUUDPPort: udp.Port,
	})
	if err == nil || !addrInUse(err) || !strings.Contains(err.Error(), "127.0.0.1:"+strconv.Itoa(held)) {
		t.Fatalf("NewHost on a taken fixed port: %v, want address already in use on %d", err, held)
	}
}
