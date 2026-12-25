package sfu

import (
	"log/slog"
	"strings"
	"testing"
	"time"
)

// within fails the test when f takes longer than limit. Each limit is several times what the bridge
// needs under the race detector on a loaded machine, and a fraction of what the old cost was.
func within(t *testing.T, limit time.Duration, f func()) {
	t.Helper()
	start := time.Now()
	f()
	if took := time.Since(start); took > limit {
		t.Fatalf("took %v, over %v", took, limit)
	}
}

// A client chooses the text of an SDP that pion cannot parse, and pion's error quotes it. A run of
// "1:" made the address pattern read to the end of the run once for each group in it: 17 s for these
// 128 KB, where the bounded pattern takes 40 ms, and about 1.5 s under the race detector and load.
func TestTheAddressPatternIsBoundedOnARunOfGroups(t *testing.T) {
	run := strings.Repeat("1:", 64<<10)
	within(t, 5*time.Second, func() { addrPattern.ReplaceAllString(run, "[addr]") })
}

func TestATextIsCutBeforeItIsMasked(t *testing.T) {
	long := strings.Repeat("x", maxScan-4) + " 203.0.113.7:50000 " + strings.Repeat("1:", 1<<20)
	var got string
	within(t, time.Second, func() { got = masked(long, len(long)) })
	if len(got) > maxScan+len("…") {
		t.Fatalf("masked kept %d bytes, over the %d it reads", len(got), maxScan)
	}
	if strings.ContainsAny(strings.TrimRight(got, "x…"), "0123456789") {
		t.Fatalf("half an address is left at the cut: %q", got[len(got)-24:])
	}
}

// A zone cut in the middle is still an address with a zone, and is masked whole.
func TestAZoneCutInTheMiddleIsStillMasked(t *testing.T) {
	got := masked(strings.Repeat("x", maxScan-11)+" fe80::1%wlan0 and more", 2*maxScan)
	if strings.Contains(got, "fe80") || !strings.Contains(got, "[addr]") {
		t.Fatalf("the address at the cut is not masked: %q", got[len(got)-24:])
	}
}

func TestACutNeverLeavesHalfARune(t *testing.T) {
	got := masked(strings.Repeat("x", maxScan-1)+"é"+strings.Repeat("y", 64), 2*maxScan)
	if strings.ContainsRune(got, '\uFFFD') || !strings.HasSuffix(got, "x…") {
		t.Fatalf("the cut is not on a rune boundary: %q", got[len(got)-8:])
	}
}

// Every text the bridge forwards takes the same road: a message, an error, an allowed value, a room.
// Without the cut these five take 1.5 s.
func TestEveryForwardedTextIsBounded(t *testing.T) {
	run := strings.Repeat("1:", 1<<20)
	within(t, 500*time.Millisecond, func() {
		for _, a := range []slog.Attr{
			slog.String("reason", run),
			slog.String("error", run),
			slog.Any("state", stringer(run)),
			slog.Any("status", struct{}{}),
			slog.String("room", "0123456789abcdef-"+run),
		} {
			if got, ok := allow(a); ok && len(got.Value.String()) > maxError+len("…")+17 {
				t.Fatalf("%s kept %d bytes", a.Key, len(got.Value.String()))
			}
		}
	})
}

type stringer string

func (s stringer) String() string { return string(s) }
