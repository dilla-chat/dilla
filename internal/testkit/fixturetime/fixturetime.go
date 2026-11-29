// Package fixturetime is the instant every Go test that validates a committed MLS fixture runs at.
//
// The fixtures under testkit/fixtures (ds-1500, key-packages, registration) are real OpenMLS
// material, and every leaf in them carries a signed KeyPackage lifetime: valid from 2026-01-01
// (dilla-core's FIXTURE_NOT_BEFORE) until 100 years after `dilla-testkit` generated it
// (FIXTURE_LIFETIME_SECS; the generators use dilla-core's test-only `testkit` builders). The guest
// checks that lifetime against the clock the host hands it (mlswasi.Options.Now). The wall clock
// would sit inside it, but a test that needs a bounded part of the lifetime ahead of it (the
// delivery service's 91-day MaxKeyPackageLifetime, a policy one second tighter than what is left,
// a clock advanced by days) needs a clock near the end. Anchor is a fixed instant near the end of
// every committed fixture's window, read from the fixtures' own manifests, so those tests mean
// the same thing on any date.
//
// Nothing in a production build imports this package; it is imported only from _test.go files.
package fixturetime

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"sync"
	"time"
)

// Remaining is how much of the shortest committed fixture lifetime is still ahead of Anchor.
//
// It is measured back from the earliest manifest `not_after`, not forward from a `not_before`,
// because the manifests record only the expiry, and because that is the end the tests care about:
//   - every leaf's not_before is 2026-01-01 and its not_after a century later, so 60 days back
//     is past every not_before by decades. The sets must still be regenerated together:
//     MaxSpread bounds how far apart their expiries may lie;
//   - 60 days ahead is more than any test advances its fake clock by while still using the
//     fixtures, and comfortably more than the 30 days the lifetime-policy tests tighten to;
//   - it stays below the delivery service's default MaxKeyPackageLifetime (91 days), so a
//     committed KeyPackage published at Anchor is one the default policy accepts.
const Remaining = 60 * 24 * time.Hour

// manifests are the committed fixture sets whose leaves the Go tests validate, relative to
// testkit/fixtures. Each manifest's `not_after` is the earliest leaf expiry in its set.
var manifests = []string{
	"ds-1500/manifest.json",
	"key-packages/manifest.json",
	"registration/manifest.json",
}

// MaxSpread is how far the latest manifest `not_after` may lie after the earliest. The anchor is
// read from the earliest, so a set that expires much later than the others has far more than
// Remaining left at the anchor, and a test publishing one of its KeyPackages under the default
// 91-day policy would be refused. Regenerating all three sets together keeps them seconds apart;
// a lopsided regeneration fails here, loudly, instead.
const MaxSpread = 31 * 24 * time.Hour

var (
	once   sync.Once
	anchor time.Time
	err    error
)

// Anchor is Remaining before the earliest `not_after` of the committed fixture manifests, to the
// second. It panics when a manifest is missing or carries no `not_after`: every caller is a test
// that cannot run without the fixture, and the message names the generator to run.
func Anchor() time.Time {
	once.Do(func() { anchor, err = load() })
	if err != nil {
		panic(err)
	}
	return anchor
}

// Now is Anchor as a func, for mlswasi.Options.Now.
func Now() time.Time { return Anchor() }

// dir is testkit/fixtures, found from this file's own path so that every package's tests read
// the same manifests whatever their working directory.
func dir() string {
	_, file, _, ok := runtime.Caller(0)
	if !ok {
		panic("fixturetime: runtime.Caller failed")
	}
	return filepath.Join(filepath.Dir(file), "..", "..", "..", "testkit", "fixtures")
}

func load() (time.Time, error) {
	var earliest, latest uint64
	for _, rel := range manifests {
		path := filepath.Join(dir(), rel)
		raw, err := os.ReadFile(path) //nolint:gosec // G304: a fixed manifest under the repository's own testkit/fixtures
		if err != nil {
			return time.Time{}, fmt.Errorf("fixturetime: %w; regenerate the fixture with dilla-testkit", err)
		}
		var m struct {
			NotAfter uint64 `json:"not_after"`
		}
		if err := json.Unmarshal(raw, &m); err != nil {
			return time.Time{}, fmt.Errorf("fixturetime: %s: %w", path, err)
		}
		if m.NotAfter == 0 {
			return time.Time{}, fmt.Errorf("fixturetime: %s carries no not_after", path)
		}
		if earliest == 0 || m.NotAfter < earliest {
			earliest = m.NotAfter
		}
		latest = max(latest, m.NotAfter)
	}
	if err := checkSpread(earliest, latest); err != nil {
		return time.Time{}, err
	}
	return time.Unix(int64(earliest), 0).Add(-Remaining), nil
}

// checkSpread refuses manifests whose not_after values lie more than MaxSpread apart.
func checkSpread(earliest, latest uint64) error {
	if latest < earliest || latest-earliest > uint64(MaxSpread/time.Second) {
		return fmt.Errorf("fixturetime: the manifests' not_after values %d and %d lie more than %s apart; "+
			"regenerate ds-1500, key-packages and registration together with dilla-testkit", earliest, latest, MaxSpread)
	}
	return nil
}
