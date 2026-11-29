package fixturetime

import (
	"testing"
	"time"
)

// fixtureNotBefore is dilla-core's FIXTURE_NOT_BEFORE (2026-01-01T00:00:00Z), the not_before of
// every leaf in the committed testkit fixtures.
const fixtureNotBefore = 1_767_225_600

// The committed manifests load, and the anchor lies inside every fixture leaf's lifetime with
// Remaining of it still ahead.
func TestAnchorIsInsideTheCommittedFixtures(t *testing.T) {
	if _, err := load(); err != nil {
		t.Fatal(err)
	}
	if !Anchor().After(time.Unix(fixtureNotBefore, 0)) {
		t.Fatalf("anchor %s is before the fixtures' not_before", Anchor())
	}
}

func TestCheckSpreadRefusesALopsidedRegeneration(t *testing.T) {
	const day = 24 * 60 * 60
	const base = uint64(4_949_553_816)
	for _, c := range []struct {
		latest uint64
		ok     bool
	}{
		{base, true},
		{base + 3, true},
		{base + 31*day, true},
		{base + 31*day + 1, false},
		{base + 90*day, false},
		{base - 1, false},
	} {
		if err := checkSpread(base, c.latest); (err == nil) != c.ok {
			t.Errorf("checkSpread(%d, %d) = %v, want ok=%t", base, c.latest, err, c.ok)
		}
	}
}
