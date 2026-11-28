// Package fixturetime is the instant every Go test that validates a committed MLS fixture runs at.
//
// The fixtures under testkit/fixtures (ds-1500, key-packages, registration) are real OpenMLS
// material, and every leaf in them carries a signed KeyPackage lifetime: valid from about the
// moment `dilla-testkit` generated it until 84 to 90 days later. The guest checks that lifetime
// against the clock the host hands it (mlswasi.Options.Now), so a test whose clock is the wall
// clock passes on the day the fixture was generated and fails once the lifetime has run out, or
// earlier, when a test needs some of the lifetime still ahead of it (a policy maximum, a clock
// advanced by days). Anchor is a fixed instant inside every committed fixture's window, read from
// the fixtures' own manifests, so those tests mean the same thing on any date.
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
//   - every leaf of a fixture is generated at most 90 days (build_key_package's
//     KEY_PACKAGE_LIFETIME_DAYS) or 84 days (OpenMLS's default leaf lifetime) before its
//     not_after, so 60 days back is past every not_before by weeks, even when the fixture sets
//     were generated days apart, as they were;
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
	var earliest uint64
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
	}
	return time.Unix(int64(earliest), 0).Add(-Remaining), nil
}
