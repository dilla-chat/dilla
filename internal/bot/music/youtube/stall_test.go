package youtube

import (
	"strings"
	"testing"
	"time"
)

func TestStallPSILineIsRead(t *testing.T) {
	text := "some avg10=1.50 avg60=0.20 avg300=0.00 total=123456\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=99\n"
	if total, ok := parsePSITotal(text); !ok || total != 123456 {
		t.Fatalf("parsePSITotal = %d, %v, want 123456", total, ok)
	}
	if _, ok := parsePSITotal("garbage"); ok {
		t.Fatal("garbage parsed")
	}
}

func TestStallMajorFaultsAreField12(t *testing.T) {
	// The command name may hold spaces and parentheses; fields count from the last ")".
	if n, ok := parseMajorFaults("1234 (a (b) c) S 1 2 3 4 5 6 7 8 99 0 0"); !ok || n != 99 {
		t.Fatalf("parseMajorFaults = %d, %v, want 99", n, ok)
	}
	if _, ok := parseMajorFaults("garbage"); ok {
		t.Fatal("garbage parsed")
	}
}

func TestStallCgroupPathIsTheV2Line(t *testing.T) {
	if p, ok := parseCgroupPath("0::/user.slice/app.scope\n"); !ok || p != "user.slice/app.scope" {
		t.Fatalf("parseCgroupPath = %q, %v", p, ok)
	}
	if _, ok := parseCgroupPath("1:name=x:/a\n"); ok {
		t.Fatal("a v1 line parsed")
	}
}

func TestStallEvidenceNamesItsDeltasAndSource(t *testing.T) {
	got := formatEvidence(
		stallSnapshot{pressure: &stallPressure{memoryUS: 100, ioUS: 10, cpuUS: 7}, majorFaults: 5, haveFaults: true},
		stallSnapshot{pressure: &stallPressure{memoryUS: 1100, ioUS: 60, cpuUS: 307}, majorFaults: 9, haveFaults: true},
		120*time.Millisecond, true)
	want := "window evidence: cgroup memory PSI total +1000 µs, cgroup io PSI total +50 µs, cgroup cpu PSI total +300 µs, major faults +4, longest scheduling stall 120 ms"
	if got != want {
		t.Fatalf("evidence = %q, want %q", got, want)
	}
	host := formatEvidence(
		stallSnapshot{pressure: &stallPressure{host: true}},
		stallSnapshot{pressure: &stallPressure{host: true, memoryUS: 1, ioUS: 2, cpuUS: 3}},
		0, false)
	if !strings.Contains(host, "host memory PSI total +1 µs") || !strings.Contains(host, "host cpu PSI total +3 µs") || !strings.HasSuffix(host, "scheduling stall unavailable") {
		t.Fatalf("evidence = %q", host)
	}
}

func TestStallUnreadableSourcesSayUnavailable(t *testing.T) {
	got := formatEvidence(stallSnapshot{}, stallSnapshot{}, 0, false)
	want := "window evidence: pressure unavailable, major faults unavailable, scheduling stall unavailable"
	if got != want {
		t.Fatalf("evidence = %q, want %q", got, want)
	}
}

func TestStallWindowReportsItsLongestSchedulingStall(t *testing.T) {
	if got := beginStallWindow().finish(); !strings.HasPrefix(got, "window evidence: ") || strings.Contains(got, "scheduling stall unavailable") {
		t.Fatalf("evidence = %q", got)
	}
}

// A test that skips or fails inside its window leaves finish to its Cleanup, after finish may already have run.
func TestStallWindowFinishesTwiceWithoutPanicking(t *testing.T) {
	w := beginStallWindow()
	first := w.finish()
	if second := w.finish(); !strings.HasPrefix(first, "window evidence: ") || !strings.HasPrefix(second, "window evidence: ") {
		t.Fatalf("evidence = %q, then %q", first, second)
	}
}
