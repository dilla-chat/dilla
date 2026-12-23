// Package testports leases loopback port numbers to code that must hand a number, not a socket, to
// something that binds it later: LiveKit takes its signalling and ICE ports only as numbers
// (livekit-server v1.14.1 pkg/service/server.go, the net.Listen of the bind addresses, and mediatransportutil's CreateUDPMuxesFromPorts
// bind them themselves), and so do dillad's livekit.* and turn.listen settings.
//
// Asking the kernel for port 0 and releasing it is a race, not a reservation: the number comes from
// the ephemeral range (32768–60999 on Linux, 49152–65535 on macOS and Windows), which every :0 bind
// and every outgoing connection of every process on the box draws from too, so another one can
// hold it by the time the real bind runs ("bind: address already in use", ci:local go-2, 2026-11-30).
//
// A lease takes its number from [First, First+Count) instead, below every OS's ephemeral range, so
// the kernel never hands it to anyone; and it holds a sentinel listener on 127.0.0.1:Port+Count
// for as long as it is held, so no other lease, in this process or any other, takes the same
// number. The sentinel is the kernel's own bind table used as a cross-process lock: it needs no
// shared directory, works for every user and OS, and is released when the holder exits however it
// exits. A number some other program already uses is skipped when the lease is taken.
package testports

import (
	"context"
	"errors"
	"fmt"
	"math/rand/v2"
	"net"
	"os"
	"runtime"
	"strconv"
	"strings"
	"sync"
)

// First and Count bound the leased numbers: [20000, 26000). The sentinels sit Count above them, in
// [26000, 32000), still below Linux's ephemeral range. Neither range holds a port the repository
// fixes anywhere (internal/sfu's 7880–7999, the e2e hosts' 78xx and 84xx, TURN's 3478 and 13478).
const (
	First = 20000
	Count = 6000
)

// Lease is a port number held for its holder until Release: free for TCP and for UDP on every
// address when it was taken, and never leased again in the meantime.
type Lease struct {
	Port     int
	sentinel net.Listener
	once     sync.Once
}

// Take leases a port number. It fails when no number in the range is free, or when the kernel's
// ephemeral range reaches into the leased one (Linux's net.ipv4.ip_local_port_range), where the
// lease would no longer keep the number from the kernel.
func Take(ctx context.Context) (*Lease, error) {
	if err := checkEphemeral(); err != nil {
		return nil, err
	}
	var lc net.ListenConfig
	start := rand.IntN(Count) //nolint:gosec // G404: a starting point for the search, not a secret
	for i := range Count {
		port := First + (start+i)%Count
		sentinel, err := lc.Listen(ctx, "tcp", net.JoinHostPort("127.0.0.1", strconv.Itoa(port+Count)))
		if err != nil {
			if ctx.Err() != nil {
				return nil, ctx.Err()
			}
			continue // another lease, or another program, has this number
		}
		if free(ctx, port) {
			return &Lease{Port: port, sentinel: sentinel}, nil
		}
		_ = sentinel.Close()
	}
	return nil, fmt.Errorf("testports: no free port in [%d, %d)", First, First+Count)
}

// Release gives the number back. Release it only once whatever was given the number has bound it,
// or has stopped. Releasing twice, or a nil lease, is not an error.
func (l *Lease) Release() error {
	if l == nil {
		return nil
	}
	var err error
	l.once.Do(func() { err = l.sentinel.Close() })
	return err
}

// free reports whether port can be bound right now for TCP and for UDP on the unspecified address,
// which conflicts with a bind on any single address: LiveKit's UDP mux binds the port on every
// interface address it uses, and its signalling listener on its bind address. TCP is also tried on
// 127.0.0.1, because on macOS SO_REUSEADDR lets a wildcard bind succeed beside another program's
// loopback listener, so the wildcard probe alone can miss a holder of 127.0.0.1:port.
func free(ctx context.Context, port int) bool {
	var lc net.ListenConfig
	addr := net.JoinHostPort("", strconv.Itoa(port))
	ln, err := lc.Listen(ctx, "tcp", addr)
	if err != nil {
		return false
	}
	_ = ln.Close()
	lo, err := lc.Listen(ctx, "tcp", net.JoinHostPort("127.0.0.1", strconv.Itoa(port)))
	if err != nil {
		return false
	}
	_ = lo.Close()
	pc, err := lc.ListenPacket(ctx, "udp", addr)
	if err != nil {
		return false
	}
	_ = pc.Close()
	return true
}

// errEphemeralOverlap names a Linux box whose ephemeral range reaches into the leased numbers.
var errEphemeralOverlap = errors.New("testports: the kernel's ephemeral port range overlaps the leased ports")

// ephemeralRange is where Linux keeps its ephemeral range; a variable for the test.
var ephemeralRange = "/proc/sys/net/ipv4/ip_local_port_range"

// checkEphemeral refuses a Linux box whose ephemeral range starts below the sentinels' end: the
// kernel could then hand a leased number, or a sentinel's, to anyone. Other systems keep theirs at
// 49152 and above unless reconfigured; an unreadable file is not checked.
func checkEphemeral() error {
	if runtime.GOOS != "linux" {
		return nil
	}
	b, err := os.ReadFile(ephemeralRange)
	if err != nil {
		return nil //nolint:nilerr // no procfs (a sandbox): nothing to check against
	}
	lo, hi, ok := parseRange(string(b))
	if ok && lo < First+2*Count && hi >= First {
		return fmt.Errorf("%w: %s is %d-%d, leases use %d-%d", errEphemeralOverlap, ephemeralRange, lo, hi, First, First+2*Count-1)
	}
	return nil
}

// parseRange reads ip_local_port_range's "lo<TAB>hi".
func parseRange(s string) (lo, hi int, ok bool) {
	fields := strings.Fields(s)
	if len(fields) != 2 {
		return 0, 0, false
	}
	lo, err1 := strconv.Atoi(fields[0])
	hi, err2 := strconv.Atoi(fields[1])
	return lo, hi, err1 == nil && err2 == nil
}
