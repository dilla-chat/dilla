package sfu

import (
	"log/slog"
	"strings"
	"testing"
	"time"
)

// within fails the test when f takes longer than limit. The limits here are a hundred times what the
// bridge needs, so that a slow CI machine passes and the old cost, seconds for 64 KB, does not.
func within(t *testing.T, limit time.Duration, f func()) {
	t.Helper()
	start := time.Now()
	f()
	if took := time.Since(start); took > limit {
		t.Fatalf("took %v, over %v", took, limit)
	}
}

// A client chooses the text of an SDP that pion cannot parse, and pion's error quotes it. A run of
// "1:" made the address pattern read to the end of the run once for each group in it.
func TestTheAddressPatternIsBoundedOnARunOfGroups(t *testing.T) {
	run := strings.Repeat("1:", 32<<10)
	within(t, time.Second, func() { addrPattern.ReplaceAllString(run, "[addr]") })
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

func TestACutNeverLeavesHalfARune(t *testing.T) {
	got := masked(strings.Repeat("x", maxScan-1)+"é"+strings.Repeat("y", 64), 2*maxScan)
	if strings.ContainsRune(got, '\uFFFD') || !strings.HasSuffix(got, "x…") {
		t.Fatalf("the cut is not on a rune boundary: %q", got[len(got)-8:])
	}
}

// Every text the bridge forwards takes the same road: a message, an error, an allowed value, a room.
func TestEveryForwardedTextIsBounded(t *testing.T) {
	run := strings.Repeat("1:", 1<<20)
	within(t, 2*time.Second, func() {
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
