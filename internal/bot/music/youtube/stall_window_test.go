package youtube

import (
	"fmt"
	"os"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

// Evidence for a timing test's window: memory, io and cpu pressure-stall totals, major faults and the longest scheduling stall. It
// classifies nothing: a test that fails on a timing assertion appends finish's text to its failure message, so the
// next real failure carries the data a rule can be calibrated from. Mirrors clients/desktop/dilla-media/tests/
// support/stall.rs. Passing runs print nothing. Off Linux every source reads as unavailable.

const stallTick = 5 * time.Millisecond

// parsePSITotal is the total= of the "some" line of a PSI file, in µs.
func parsePSITotal(text string) (uint64, bool) {
	for _, line := range strings.Split(text, "\n") {
		if !strings.HasPrefix(line, "some ") {
			continue
		}
		for _, field := range strings.Fields(line) {
			if v, ok := strings.CutPrefix(field, "total="); ok {
				n, err := strconv.ParseUint(v, 10, 64)
				return n, err == nil
			}
		}
	}
	return 0, false
}

// parseMajorFaults is field 12 (majflt) of /proc/<pid>/stat, counted after the last ")" (the command may hold any
// text).
func parseMajorFaults(stat string) (uint64, bool) {
	i := strings.LastIndex(stat, ")")
	if i < 0 {
		return 0, false
	}
	// After the ")", field 3 (state) is the first token, so field 12 is the tenth.
	fields := strings.Fields(stat[i+1:])
	if len(fields) < 10 {
		return 0, false
	}
	n, err := strconv.ParseUint(fields[9], 10, 64)
	return n, err == nil
}

// parseCgroupPath is the cgroup v2 path of /proc/self/cgroup ("0::/user.slice/..."), without the leading slash.
func parseCgroupPath(text string) (string, bool) {
	for _, line := range strings.Split(text, "\n") {
		if p, ok := strings.CutPrefix(line, "0::"); ok {
			return strings.TrimLeft(p, "/"), true
		}
	}
	return "", false
}

// stallPressure is one pressure source's totals: the test's own cgroup's, or the whole host's.
type stallPressure struct {
	host                  bool
	memoryUS, ioUS, cpuUS uint64
}

type stallSnapshot struct {
	pressure    *stallPressure
	majorFaults uint64
	haveFaults  bool
}

func readStallFile(path string) (string, bool) {
	data, err := os.ReadFile(path)
	return string(data), err == nil
}

func pressurePair(memory, io, cpu string, host bool) *stallPressure {
	m, ok := readStallFile(memory)
	if !ok {
		return nil
	}
	i, ok := readStallFile(io)
	if !ok {
		return nil
	}
	c, ok := readStallFile(cpu)
	if !ok {
		return nil
	}
	mt, ok1 := parsePSITotal(m)
	it, ok2 := parsePSITotal(i)
	ct, ok3 := parsePSITotal(c)
	if !ok1 || !ok2 || !ok3 {
		return nil
	}
	return &stallPressure{host: host, memoryUS: mt, ioUS: it, cpuUS: ct}
}

func takeStallSnapshot() stallSnapshot {
	var s stallSnapshot
	if runtime.GOOS != "linux" {
		return s
	}
	if text, ok := readStallFile("/proc/self/cgroup"); ok {
		if path, ok := parseCgroupPath(text); ok {
			dir := "/sys/fs/cgroup/" + path
			s.pressure = pressurePair(dir+"/memory.pressure", dir+"/io.pressure", dir+"/cpu.pressure", false)
		}
	}
	if s.pressure == nil {
		s.pressure = pressurePair("/proc/pressure/memory", "/proc/pressure/io", "/proc/pressure/cpu", true)
	}
	if text, ok := readStallFile("/proc/self/stat"); ok {
		s.majorFaults, s.haveFaults = parseMajorFaults(text)
	}
	return s
}

func deltaUS(a, b uint64) uint64 {
	if b < a {
		return 0
	}
	return b - a
}

// formatEvidence is the evidence line for a window from its two snapshots and its longest scheduling stall.
func formatEvidence(before, after stallSnapshot, longest time.Duration, haveStall bool) string {
	pressure := "pressure unavailable"
	if before.pressure != nil && after.pressure != nil && before.pressure.host == after.pressure.host {
		source := "cgroup"
		if before.pressure.host {
			source = "host"
		}
		pressure = fmt.Sprintf("%s memory PSI total +%d µs, %s io PSI total +%d µs, %s cpu PSI total +%d µs",
			source, deltaUS(before.pressure.memoryUS, after.pressure.memoryUS),
			source, deltaUS(before.pressure.ioUS, after.pressure.ioUS),
			source, deltaUS(before.pressure.cpuUS, after.pressure.cpuUS))
	}
	faults := "major faults unavailable"
	if before.haveFaults && after.haveFaults {
		faults = fmt.Sprintf("major faults +%d", deltaUS(before.majorFaults, after.majorFaults))
	}
	stall := "scheduling stall unavailable"
	if haveStall {
		stall = fmt.Sprintf("longest scheduling stall %d ms", longest.Milliseconds())
	}
	return "window evidence: " + pressure + ", " + faults + ", " + stall
}

// stallWindow is an open measurement window. A sampler goroutine sleeps a fixed tick and records its largest
// oversleep: a whole-process stall shows as one big oversleep, where a sum such as run-delay would hide the worst.
type stallWindow struct {
	before  stallSnapshot
	stop    chan struct{}
	stopped sync.Once
	done    sync.WaitGroup
	worstNS atomic.Int64
}

func beginStallWindow() *stallWindow {
	w := &stallWindow{before: takeStallSnapshot(), stop: make(chan struct{})}
	w.done.Add(1)
	go func() {
		defer w.done.Done()
		for {
			start := time.Now()
			select {
			case <-w.stop:
				return
			case <-time.After(stallTick):
			}
			over := time.Since(start) - stallTick
			for {
				cur := w.worstNS.Load()
				if int64(over) <= cur || w.worstNS.CompareAndSwap(cur, int64(over)) {
					break
				}
			}
		}
	}()
	return w
}

// finish closes the window and returns its evidence line. It may run more than once: a test registers it with
// t.Cleanup so a skip or failure inside the window still stops the sampler.
func (w *stallWindow) finish() string {
	after := takeStallSnapshot()
	w.stopped.Do(func() { close(w.stop) })
	w.done.Wait()
	return formatEvidence(w.before, after, time.Duration(w.worstNS.Load()), true)
}
