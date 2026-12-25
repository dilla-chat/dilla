package obs

import (
	"strings"
	"testing"
	"time"
)

// Each mask alone, without the cut in front of it, on a long run of what makes it work hardest. Their time has to grow with
// the text and not with its square: with the unbounded repetitions addrPattern once had, 64 KB of "1:" takes over 3 s. It
// takes 15 ms here and 260 ms under the race detector, and no other text takes longer. The best of three counts, so that
// a busy runner does not fail it.
func TestEveryMaskIsLinear(t *testing.T) {
	const limit = time.Second
	for _, m := range []struct {
		name  string
		mask  func(string) string
		size  int
		units []string
	}{
		{"addresses", maskAddrs, 64 << 10, []string{"1:"}},
		{"addresses", maskAddrs, 32 << 10, []string{":", "1::", "[1:1:1:1:1", "::1%a", "1.1.1.1.", "[::"}},
		{"emails", maskEmails, 64 << 10, []string{"a@a.aa.1.1", "a@", "a.", "a%40a.aa.1.", "%40a.aa%401", "a@a.", "a"}},
		{"hex", cutHex, 64 << 10, []string{"0123456789abcdef", "0123456789abcdef0123456789abcde ", "0 "}},
	} {
		for _, unit := range m.units {
			long := strings.Repeat(unit, m.size/len(unit))
			best := time.Hour
			for try := 0; try < 3 && best > limit; try++ {
				start := time.Now()
				m.mask(long)
				best = min(best, time.Since(start))
			}
			if best > limit {
				t.Errorf("%s: %s for %d KB of %q", m.name, best, m.size>>10, unit)
			}
		}
	}
}
